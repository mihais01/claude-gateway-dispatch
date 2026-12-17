# ADR 0002: Windows UI Automation access and conversation data strategy

- **Status:** Accepted (Step 7: transcript-metadata mapping, unique target verification, non-active selection, version self-check, serialization, and locked/minimized detection implemented; live selection/locked/minimized probes pending)
- **Date:** 2026-12-16
- **Decision owners:** Windows integration, Architecture

## Context

Remote prompt submission into an existing Claude Desktop session requires identifying the right session/window and entering text without disturbing local drafts or unrelated sessions. Conversation monitoring also needs a reliable way to show historical and live messages.

Step 2 probed a live Claude Desktop (MSIX 19.28495.1.0) process read-only from PowerShell using `System.Windows.Automation`:

- Top-level window class `Chrome_WidgetWin_1`, title `Claude`, with multiple child `WebView` documents.
- The **ControlView** tree exposed only 18 nodes (custom Chromium accessibility bridge), with the web content collapsed into a single `Document`.
- The **RawView** tree exposed the Chromium/Electron accessibility tree: `Document`/`RootWebArea`, `Group`, `Text`, `Button`, `ListItem`, `RadioButton`, `ComboBox` elements with accessible names and, for some controls, generated `AutomationId` values (e.g. `base-ui-…`). The observed tree included the application settings navigation and controls, confirming UIA can read semantic names, states, and enablement.
- The window at probe time was showing a settings view; the main session list and prompt composer were not mapped. Offscreen state, enablement, and automation identifiers are available for version-aware selection checks.
- Locked-screen, minimized, background/minimized, and restart behavior were not tested in Step 2.

Synthetic transcript probe (Claude Code 2.1.332, prompt content controlled by the investigator):

- Transcripts are JSONL under `~/.claude/projects/<encoded-cwd>/<session-id>.jsonl`.
- Rows include many non-conversation types (`attachment`, `api-request`, `api-request-shape`, `api-request-blob`, `file-history-snapshot`, `last-prompt`, `atis-latch`, `cost-state`, `queue-operation`, `system`), plus `user` and `assistant` rows.
- `user`/`assistant` rows have `message` with `role` and `content` (string for user text, array of blocks for assistant). Assistant blocks include `text`, `thinking`, and `tool_use` (`id`, `name`, `input`). Tool results are `user` rows whose content contains `tool_result` (`tool_use_id`, `content`, `is_error`) and often a top-level `toolUseResult` object.
- Rows carry `sessionId`, `cwd`, `gitBranch`, `version`, `uuid`, `parentUuid`, and timestamps; the transcript file is written asynchronously and may lag the live conversation (official docs), and Stop hooks explicitly warn the file may not include the final message yet.

## Decision

1. **Immediate events and final responses:** prefer hook payload data (`Stop.last_assistant_message`, tool inputs/results in Pre/PostToolUse) for live state, completion detection, and conversation tail. Use transcript reading as a secondary, incremental, read-only source for history, tool result details, and recovery after backend restart.
2. **Transcript reader design:** parse JSONL incrementally with file offset persistence, tolerate partial trailing lines, rotation/truncation, duplicates (stable event identity using row UUID/tool use ID), and filter to conversation-relevant `user`/`assistant` rows. Never write to transcript files. Implemented as `crates/backend/src/conversation.rs` + `GET /api/v1/sessions/{id}/conversation` with bounded windows, opaque prefix-hash cursors, assistant block grouping by `message.id`, `tool_use`/`tool_result` linking, and omission of thinking/signatures/base64; the mobile session screen polls appended deltas while visible and uses realtime events as wake-ups (raw Activity UI removed).
3. **Windows UI Automation:** use RawView-based semantic UIA (not screen coordinates) as the primary prompt submission and session selection mechanism. Prefer `ValuePattern`/`InvokePattern`/`SelectionItemPattern` and accessibility names; treat `AutomationId` values containing generated hashes as unstable and prefer stable roles/names with structural context.
4. **Version-aware selectors:** encapsulate selectors behind a versioned adapter with a compatibility self-check at startup. When the expected controls are missing or ambiguous, disable affected remote controls and report diagnostics rather than falling back to blind input injection.
5. **Target safety:** serialize UI-mutating operations; resolve the intended session, revalidate the target/session state, verify no conflicting draft, execute, verify delivery via hooks/transcript, then release the lock. Never fall back to another session. Never overwrite an unsent draft.
6. **Fallback input injection:** only if semantic UIA value setting proves insufficient, keep injection opt-in, foreground/session-verified, and never bypass Windows lock-screen or protected desktop boundaries.
7. **Probe gate:** before implementing production prompt submission, map the composer and session list controls in an interactive main view and test foreground, background, minimized, locked, and post-restart behavior, documenting each status in `docs/FEASIBILITY.md`.

## Consequences

- Conversation rendering can start quickly from hooks and reconcile with incremental transcript parsing without full-file rescans.
- UIA selectors will need maintenance as Claude Desktop updates; the adapter must fail safe and surface compatibility issues.
- Transcript content is untrusted user data: it must be sanitized for Markdown rendering and never executed or used to authorize commands.
- Step 3 UI work depends on the remaining UIA selector mapping and locked-screen probes.
