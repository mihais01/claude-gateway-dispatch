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
| Local inference gateway | loopback HTTP (`127.0.0.1`), provider-agnostic OpenAI/Anthropic-compatible endpoint |

Other deployments will have different versions. Version-aware behavior and compatibility diagnostics are required in later steps.

## Capability matrix

| Capability | Status | Notes |
|---|---|---|
| Project-scoped hook configuration in a synthetic project | VERIFIED | `.claude/settings.json` hooks fired without touching global settings. |
| `SessionStart` hook event | VERIFIED | Fired on startup in print-mode CLI. Payload fields: `session_id`, `transcript_path`, `cwd`, `hook_event_name`, `source`. |
| `UserPromptSubmit` hook event | VERIFIED | Payload adds `prompt_id`, `permission_mode`, `prompt`. |
| `PreToolUse` hook event | VERIFIED | Payload adds `tool_name`, `tool_input`, `tool_use_id`. |
| `PostToolUse` hook event | VERIFIED | Payload adds `tool_response`, `duration_ms` alongside tool fields. |
| `Stop` hook event | VERIFIED | Payload includes `last_assistant_message`, `stop_hook_active`, `background_tasks`, `session_crons`. |
| `SessionEnd` hook event | VERIFIED | Payload includes `reason`. |
| Hook payload delivery from Claude Code in print mode through the existing gateway | VERIFIED | Controlled synthetic prompt completed and all hook events arrived. |
| Hooks active in Claude Desktop's bundled Code runtime | VERIFIED_WITH_LIMITATIONS | A `SessionStart` hook fired in the desktop Code session running this investigation. Full hook event coverage inside an independent Desktop UI session is NOT_TESTED. |
| `PermissionRequest` hook event payload and blocking response protocol | NOT_TESTED | Event names accepted in config; behavior requires an interactive permission prompt probe. |
| `Notification` / `PostToolUseFailure` / `StopFailure` / `TaskCompleted` / `SubagentStart` / `SubagentStop` payloads | NOT_TESTED | Candidate events registered; not yet exercised. |
| Remote prompt submission into an existing Desktop session | NOT_TESTED | Primary risk area; requires UI Automation / documented input investigation. |
| Remote permission approve/reject | NOT_TESTED | Depends on hook response protocol and Desktop interaction path. |
| Remote question / plan-approval answering | NOT_TESTED | Protocol needs verification before implementation. |
| Transcript reading | NOT_TESTED | Layout observed (`~/.claude/projects/<encoded-cwd>/<session-id>.jsonl`); parsing/incremental reading not implemented. |
| Locked-screen behavior (E2E-026) | NOT_TESTED | Must be investigated before promising unattended operation. |
| Windows UI Automation access to Claude Desktop controls | NOT_TESTED | Next feasibility step. |

## Observed hook payload field sets (synthetic probe)

Sanitized field names only:

- `SessionStart`: `session_id`, `transcript_path`, `cwd`, `hook_event_name`, `source`
- `UserPromptSubmit`: `session_id`, `transcript_path`, `cwd`, `prompt_id`, `permission_mode`, `hook_event_name`, `prompt`
- `PreToolUse`: previous fields + `effort`, `tool_name`, `tool_input`, `tool_use_id`
- `PostToolUse`: previous fields + `tool_response`, `duration_ms`
- `Stop`: `session_id`, `transcript_path`, `cwd`, `prompt_id`, `permission_mode`, `effort`, `hook_event_name`, `stop_hook_active`, `last_assistant_message`, `background_tasks`, `session_crons`
- `SessionEnd`: `session_id`, `transcript_path`, `cwd`, `prompt_id`, `hook_event_name`, `reason`

## Open questions for Phase 1

1. Which hook events fire inside a real Claude Desktop Code-tab session for tool use, permission prompts, questions, plan approval, and failure paths?
2. What exact blocking response schema does `PermissionRequest` (and any question-related hook) expect, and does the installed Claude Code runtime validate it?
3. How can a remote prompt be delivered into a specific existing Claude Desktop session without corrupting drafts or targeting the wrong session?
4. What works when Claude Desktop is minimized, backgrounded, or the workstation is locked?
5. Does Claude Desktop launch hook commands with enough identity context (`session_id`, `cwd`) to correlate a hook session to a Desktop window/tab?
